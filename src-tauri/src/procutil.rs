use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::Duration;

/// Cancellation and current-child tracking for a running batch.
#[derive(Debug, Default)]
pub struct JobControl {
    cancel: AtomicBool,
    pid: Mutex<Option<u32>>,
}

impl JobControl {
    pub fn reset(&self) {
        self.cancel.store(false, Ordering::SeqCst);
        *self.pid.lock().unwrap() = None;
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
        if let Some(pid) = *self.pid.lock().unwrap() {
            kill_tree(pid);
        }
    }

    fn set_pid(&self, pid: u32) {
        *self.pid.lock().unwrap() = Some(pid);
    }

    fn clear_pid(&self) {
        *self.pid.lock().unwrap() = None;
    }
}

/// Create a command that never flashes a console window on Windows and runs
/// in its own process group on Unix so the whole tree can be cancelled.
pub fn silent_command(program: &Path) -> Command {
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    cmd
}

pub fn run_capture(program: &Path, args: &[String]) -> Result<Output, String> {
    silent_command(program)
        .args(args)
        .output()
        .map_err(|e| format!("spawn {}: {e}", program.display()))
}

pub fn run_capture_timeout(
    program: &Path,
    args: &[String],
    timeout: Duration,
) -> Result<Output, String> {
    let child = silent_command(program)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("spawn {}: {e}", program.display()))?;
    let pid = child.id();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let result = child.wait_with_output();
        let _ = tx.send(result);
    });
    match rx.recv_timeout(timeout) {
        Ok(Ok(output)) => Ok(output),
        Ok(Err(e)) => Err(format!("wait {}: {e}", program.display())),
        Err(_) => {
            kill_tree(pid);
            let _ = rx.recv_timeout(Duration::from_secs(2));
            Err("timeout".to_string())
        }
    }
}

pub struct RunOutcome {
    pub status: ExitStatus,
    pub cancelled: bool,
}

/// Receives every line a child process prints; `true` means stderr.
pub type LineHandler = Arc<dyn Fn(&str, bool) + Send + Sync>;

pub struct RunOptions<'a> {
    pub program: &'a Path,
    pub args: &'a [String],
    pub log_path: &'a Path,
    pub control: &'a JobControl,
    pub poll: Duration,
    /// Called for every stdout/stderr line; the bool is true for stderr.
    pub on_line: Option<LineHandler>,
    /// Called on every poll tick while the process is alive.
    pub on_poll: Option<Box<dyn FnMut() + Send>>,
}

/// Run a child, stream its output into a log file, poll for progress and
/// support cooperative cancellation.
pub fn run_poll(opts: RunOptions<'_>) -> Result<RunOutcome, String> {
    let log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(opts.log_path)
        .map_err(|e| format!("open log {}: {e}", opts.log_path.display()))?;

    let mut child = silent_command(opts.program)
        .args(opts.args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("spawn {}: {e}", opts.program.display()))?;
    let pid = child.id();
    opts.control.set_pid(pid);

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let mut pumps = Vec::new();
    if let Some(out) = stdout {
        let log = log.try_clone().map_err(|e| e.to_string())?;
        let cb = opts.on_line.clone();
        pumps.push(thread::spawn(move || pump(out, log, false, cb)));
    }
    if let Some(err) = stderr {
        let log = log.try_clone().map_err(|e| e.to_string())?;
        let cb = opts.on_line.clone();
        pumps.push(thread::spawn(move || pump(err, log, true, cb)));
    }

    let mut on_poll = opts.on_poll;
    let mut cancelled = false;
    let status = loop {
        if opts.control.is_cancelled() {
            cancelled = true;
            kill_tree(pid);
            match child.wait() {
                Ok(status) => break status,
                Err(e) => {
                    opts.control.clear_pid();
                    return Err(format!("wait after cancel: {e}"));
                }
            }
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if let Some(cb) = on_poll.as_mut() {
                    cb();
                }
                thread::sleep(opts.poll);
            }
            Err(e) => {
                opts.control.clear_pid();
                return Err(format!("wait: {e}"));
            }
        }
    };
    opts.control.clear_pid();
    for pump in pumps {
        let _ = pump.join();
    }
    Ok(RunOutcome { status, cancelled })
}

fn pump<R: Read + Send + 'static>(
    reader: R,
    mut log: File,
    stderr: bool,
    on_line: Option<LineHandler>,
) {
    let reader = BufReader::new(reader);
    for line in reader.lines().map_while(Result::ok) {
        let _ = writeln!(log, "{}", line);
        let _ = log.flush();
        if let Some(cb) = &on_line {
            cb(&line, stderr);
        }
    }
}

#[cfg(unix)]
pub fn kill_tree(pid: u32) {
    unsafe {
        libc::kill(-(pid as i32), libc::SIGTERM);
    }
    thread::sleep(Duration::from_millis(350));
    unsafe {
        libc::kill(-(pid as i32), libc::SIGKILL);
        libc::kill(pid as i32, libc::SIGKILL);
    }
}

#[cfg(windows)]
pub fn kill_tree(pid: u32) {
    let _ = silent_command(Path::new("taskkill"))
        .args(["/PID", &pid.to_string(), "/T", "/F"])
        .output();
}

pub fn tail_file(path: &Path, max_chars: usize) -> Option<String> {
    let data = std::fs::read(path).ok()?;
    let start = data.len().saturating_sub(max_chars);
    let text = String::from_utf8_lossy(&data[start..]).to_string();
    if start > 0 {
        Some(format!("…\n{text}"))
    } else {
        Some(text)
    }
}

pub fn count_files(dir: &Path, extension: &str) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut count = 0;
    for entry in entries.flatten() {
        if entry
            .path()
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case(extension))
            .unwrap_or(false)
        {
            count += 1;
        }
    }
    count
}

pub fn first_frame_number(dir: &Path) -> u32 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut min: Option<u32> = None;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if let Some(rest) = name.strip_prefix("frame_") {
            if let Some(digits) = rest.strip_suffix(".png") {
                if let Ok(n) = digits.parse::<u32>() {
                    min = Some(min.map_or(n, |m| m.min(n)));
                }
            }
        }
    }
    min.unwrap_or(0)
}

/// Escape a path for use inside an ffmpeg filter argument.  Windows drive
/// letters need their colon escaped; single quotes are also protected.
pub fn filter_escape(path: &Path) -> String {
    #[allow(unused_mut)]
    let mut s = path.to_string_lossy().replace('\\', "/");
    #[cfg(windows)]
    {
        s = s.replace(':', "\\:");
    }
    format!("'{}'", s.replace('\'', "\\'"))
}

pub fn open_external(target: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = silent_command(Path::new("open"));
        c.arg(target);
        c
    };
    #[cfg(windows)]
    let mut cmd = {
        let mut c = silent_command(Path::new("cmd"));
        c.args(["/C", "start", ""]).arg(target);
        c
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut cmd = {
        let mut c = silent_command(Path::new("xdg-open"));
        c.arg(target);
        c
    };
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| format!("open {target}: {e}"))
}

/// Render a path for an external process argument.
///
/// On Windows, `std::env::current_exe` (and therefore Tauri's resource
/// directory) can be a verbatim `\\?\` path.  The ncnn sidecars do not
/// understand that prefix and treat the argument as relative, so strip it
/// before handing paths to child processes.
pub fn path_string(path: &Path) -> String {
    let text = path.to_string_lossy();
    #[cfg(windows)]
    {
        if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
            return format!(r"\\{rest}");
        }
        if let Some(rest) = text.strip_prefix(r"\\?\") {
            return rest.to_string();
        }
    }
    text.to_string()
}

pub fn unique_suffix_path(path: &Path) -> PathBuf {
    if !path.exists() {
        return path.to_path_buf();
    }
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("output");
    let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("mp4");
    for i in 1..10_000 {
        let candidate = parent.join(format!("{stem}_{i}.{ext}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    path.to_path_buf()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn tail_file_returns_everything_when_small() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("job.log");
        fs::write(&path, "alpha\nbeta\n").unwrap();
        assert_eq!(tail_file(&path, 100).as_deref(), Some("alpha\nbeta\n"));
    }

    #[test]
    fn tail_file_truncates_and_marks_the_prefix() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("job.log");
        fs::write(&path, "0123456789").unwrap();
        let tail = tail_file(&path, 4).unwrap();
        assert_eq!(tail, "…\n6789");
    }

    #[test]
    fn tail_file_returns_none_for_missing_file() {
        let dir = tempfile::tempdir().unwrap();
        assert!(tail_file(&dir.path().join("nope.log"), 10).is_none());
    }

    #[test]
    fn count_files_matches_extension_case_insensitively() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["a.png", "b.PNG", "c.jpg", "d.png.part"] {
            fs::write(dir.path().join(name), b"x").unwrap();
        }
        assert_eq!(count_files(dir.path(), "png"), 2);
        assert_eq!(count_files(dir.path(), "PNG"), 2);
        assert_eq!(count_files(dir.path(), "jpg"), 1);
    }

    #[test]
    fn count_files_returns_zero_for_missing_dir() {
        assert_eq!(count_files(Path::new("/definitely/not/here"), "png"), 0);
    }

    #[test]
    fn first_frame_number_picks_the_lowest_index() {
        let dir = tempfile::tempdir().unwrap();
        for name in [
            "frame_00000010.png",
            "frame_00000003.png",
            "frame_00000007.png",
            "other.png",
        ] {
            fs::write(dir.path().join(name), b"x").unwrap();
        }
        assert_eq!(first_frame_number(dir.path()), 3);
    }

    #[test]
    fn first_frame_number_defaults_to_zero() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("frame_bad.png"), b"x").unwrap();
        assert_eq!(first_frame_number(dir.path()), 0);
        assert_eq!(first_frame_number(Path::new("/definitely/not/here")), 0);
    }

    #[test]
    fn filter_escape_quotes_and_protects_apostrophes() {
        assert_eq!(filter_escape(Path::new("/tmp/a b.trf")), "'/tmp/a b.trf'");
        assert_eq!(
            filter_escape(Path::new("/tmp/it's.trf")),
            "'/tmp/it\\'s.trf'"
        );
    }

    #[test]
    fn unique_suffix_path_keeps_free_names() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.mp4");
        assert_eq!(unique_suffix_path(&path), path);
    }

    #[test]
    fn unique_suffix_path_increments_past_taken_names() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.mp4");
        fs::write(&path, b"x").unwrap();
        assert_eq!(unique_suffix_path(&path), dir.path().join("out_1.mp4"));
        fs::write(dir.path().join("out_1.mp4"), b"x").unwrap();
        assert_eq!(unique_suffix_path(&path), dir.path().join("out_2.mp4"));
    }

    #[test]
    fn unique_suffix_path_uses_fallbacks_without_stem_or_extension() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("noext");
        fs::write(&path, b"x").unwrap();
        assert_eq!(unique_suffix_path(&path), dir.path().join("noext_1.mp4"));
    }

    #[test]
    fn path_string_round_trips_utf8() {
        let path = Path::new("/tmp/视频 01.mp4");
        assert_eq!(path_string(path), "/tmp/视频 01.mp4");
    }

    #[cfg(windows)]
    #[test]
    fn path_string_strips_windows_verbatim_prefix() {
        let path = Path::new(r"\\?\E:\video\models\model.param");
        assert_eq!(path_string(path), r"E:\video\models\model.param");
    }

    #[cfg(windows)]
    #[test]
    fn path_string_strips_windows_verbatim_unc_prefix() {
        let path = Path::new(r"\\?\UNC\server\share\model.bin");
        assert_eq!(path_string(path), r"\\server\share\model.bin");
    }
}
