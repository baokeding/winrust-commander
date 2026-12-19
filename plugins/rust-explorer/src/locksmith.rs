//! "Who is using this?" (PowerToys' File Locksmith): the processes that hold the selected files open, through the Restart
//! Manager, which is what Windows' own "file in use" dialogs ask. A folder means the files under it (at most LIMIT).
//! The answer comes in a message box that offers to end those processes.

use super::*;
use windows_sys::Win32::System::RestartManager::{CCH_RM_SESSION_KEY, RM_PROCESS_INFO, RmEndSession, RmGetList, RmRegisterResources, RmStartSession};
use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE, QueryFullProcessImageNameW, TerminateProcess};

const LIMIT: usize = 5000;

/// The files under `paths` (folders walked, at most LIMIT).
fn files_of(paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut todo: Vec<PathBuf> = paths.to_vec();
    while let Some(p) = todo.pop() {
        if out.len() >= LIMIT { break; }
        match fs::symlink_metadata(&p) {
            Ok(m) if m.is_dir() => if let Ok(rd) = fs::read_dir(&p) { todo.extend(rd.flatten().map(|e| e.path())); },
            Ok(_) => out.push(p),
            Err(_) => {}
        }
    }
    out
}

pub struct Locker { pub pid: u32, pub name: String, pub exe: String }

fn exe_of(pid: u32) -> String {
    unsafe {
        let ph = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if ph.is_null() { return String::new(); }
        let mut buf = [0u16; 1024];
        let mut n = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(ph, 0, buf.as_mut_ptr(), &mut n) != 0;
        CloseHandle(ph);
        if ok { String::from_utf16_lossy(&buf[..n as usize]) } else { String::new() }
    }
}

/// The processes holding any of `files` open.
pub fn lockers(files: &[PathBuf]) -> Result<Vec<Locker>, String> {
    unsafe {
        let mut session = 0u32;
        let mut key = [0u16; CCH_RM_SESSION_KEY as usize + 1];
        let r = RmStartSession(&mut session, 0, key.as_mut_ptr());
        if r != 0 { return Err(format!("RmStartSession {r}")); }
        let wide: Vec<Vec<u16>> = files.iter().map(|f| w(&f.to_string_lossy())).collect();
        let ptrs: Vec<*const u16> = wide.iter().map(|v| v.as_ptr()).collect();
        let mut out = Vec::new();
        let mut err = None;
        // registering in chunks keeps one bad name from losing the rest
        for chunk in ptrs.chunks(500) {
            let r = RmRegisterResources(session, chunk.len() as u32, chunk.as_ptr(), 0, ptr::null(), 0, ptr::null());
            if r != 0 { err = Some(format!("RmRegisterResources {r}")); }
        }
        let mut cap = 16u32;
        loop {
            let mut list: Vec<RM_PROCESS_INFO> = vec![std::mem::zeroed(); cap as usize];
            let (mut needed, mut n, mut reasons) = (0u32, cap, 0u32);
            let r = RmGetList(session, &mut needed, &mut n, list.as_mut_ptr(), &mut reasons);
            if r == 234 { cap = needed + 4; continue; } // ERROR_MORE_DATA
            if r != 0 { err = Some(format!("RmGetList {r}")); break; }
            for i in list.iter().take(n as usize) {
                let pid = i.Process.dwProcessId;
                let len = i.strAppName.iter().position(|&c| c == 0).unwrap_or(i.strAppName.len());
                out.push(Locker { pid, name: String::from_utf16_lossy(&i.strAppName[..len]), exe: exe_of(pid) });
            }
            break;
        }
        RmEndSession(session);
        if out.is_empty() && let Some(e) = err { return Err(e); }
        out.sort_by_key(|l| l.pid);
        out.dedup_by_key(|l| l.pid);
        Ok(out)
    }
}

fn kill(pid: u32) -> bool {
    unsafe {
        let ph = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if ph.is_null() { return false; }
        let ok = TerminateProcess(ph, 1) != 0;
        CloseHandle(ph);
        ok
    }
}

/// The menu command: find, tell, and offer to end them.
pub(super) fn show(h: HWND, paths: &[PathBuf]) {
    let title = w(t!("Кто использует", "Who is using this", zh: "谁在占用", tw: "誰在佔用"));
    let files = files_of(paths);
    let found = lockers(&files);
    unsafe {
        match found {
            Err(e) => { MessageBoxW(h, w(&e).as_ptr(), title.as_ptr(), MB_OK | MB_ICONWARNING); }
            Ok(v) if v.is_empty() => {
                let text = tf!("Ни одна программа не держит открытыми эти файлы ({}).", "No program holds these files open ({} checked).", zh: "没有程序占用这些文件（共检查 {} 个）。", tw: "沒有程式佔用這些檔案（共檢查 {} 個）。", files.len());
                MessageBoxW(h, w(&text).as_ptr(), title.as_ptr(), MB_OK | MB_ICONINFORMATION);
            }
            Ok(v) => {
                let lines: Vec<String> = v.iter().map(|l| if l.exe.is_empty() { format!("{}  (PID {})", l.name, l.pid) } else { format!("{}  (PID {})\n    {}", l.name, l.pid, l.exe) }).collect();
                let text = tf!("Эти файлы держат открытыми:\n\n{}\n\nЗавершить эти процессы?", "These programs hold the files open:\n\n{}\n\nEnd these processes?", zh: "以下程序正在占用这些文件：\n\n{}\n\n结束这些进程？（未保存的内容会丢失）", tw: "以下程式正在佔用這些檔案：\n\n{}\n\n結束這些處理程序？（未儲存的內容會遺失）", lines.join("\n"));
                if MessageBoxW(h, w(&text).as_ptr(), title.as_ptr(), MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2) == IDYES {
                    let failed: Vec<String> = v.iter().filter(|l| !kill(l.pid)).map(|l| format!("{} (PID {})", l.name, l.pid)).collect();
                    if !failed.is_empty() {
                        let text = tf!("Не удалось завершить (нужны права администратора?):\n{}", "Could not end (administrator rights needed?):\n{}", zh: "以下进程没能结束（可能需要管理员权限）：\n{}", tw: "以下處理程序無法結束（可能需要系統管理員權限）：\n{}", failed.join("\n"));
                        MessageBoxW(h, w(&text).as_ptr(), title.as_ptr(), MB_OK | MB_ICONWARNING);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn finds_this_process_holding_a_file() {
        let p = std::env::temp_dir().join(format!("locksmith-test-{}.txt", std::process::id()));
        let f = std::fs::File::create(&p).unwrap();
        let found = super::lockers(std::slice::from_ref(&p)).unwrap();
        assert!(found.iter().any(|l| l.pid == std::process::id()), "own pid missing: {:?}", found.iter().map(|l| l.pid).collect::<Vec<_>>());
        drop(f);
        assert!(super::lockers(std::slice::from_ref(&p)).unwrap().iter().all(|l| l.pid != std::process::id()));
        let _ = std::fs::remove_file(p);
    }
}
