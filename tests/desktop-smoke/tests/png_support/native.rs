#[path = "../isolation_support/mod.rs"]
mod isolation;
use super::{capture_when_ready, Png};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Mutex,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, RECT},
    Graphics::Gdi::*,
    Storage::Xps::PrintWindow,
    UI::{
        HiDpi::{
            GetDpiForWindow, SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT,
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        },
        WindowsAndMessaging::*,
    },
};

struct DpiContext(DPI_AWARENESS_CONTEXT);
impl DpiContext {
    fn enter() -> Result<Self, String> {
        let old =
            unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        if old.is_null() {
            Err("cannot set per-monitor DPI awareness".into())
        } else {
            Ok(Self(old))
        }
    }
}
impl Drop for DpiContext {
    fn drop(&mut self) {
        unsafe {
            SetThreadDpiAwarenessContext(self.0);
        }
    }
}
pub struct App {
    child: Mutex<isolation::Launched>,
    watch: Mutex<isolation::WindowWatch>,
    _temp: tempfile::TempDir,
    log: PathBuf,
    stderr: PathBuf,
}
pub fn launch(
    exe: &Path,
    home: &Path,
    target: &str,
    state: &str,
    lang: &str,
    theme: &str,
    size: (u32, u32),
) -> App {
    let temp = tempfile::tempdir().expect("temporary capture directory");
    let log = temp.path().join("perf.jsonl");
    let stderr = temp.path().join("stderr.log");
    let err = fs::File::create(&stderr).expect("stderr capture");
    let size_arg = format!("{}x{}", size.0, size.1);
    let log_arg = log.to_str().expect("capture log path is not UTF-8");
    let mut args = vec!["--demo", "--target", target, "--state", state];
    if lang == "en" {
        args.push("--english");
    }
    if theme == "light" {
        args.push("--light");
    }
    args.extend(["--size", &size_arg, "--perf-log", log_arg]);
    let child = isolation::launch(exe, home, &args, Stdio::from(err));
    let watch = isolation::WindowWatch::start(child.child.id(), child.place);
    App {
        child: Mutex::new(child),
        watch: Mutex::new(watch),
        _temp: temp,
        log,
        stderr,
    }
}
impl App {
    /// Complete the whole run, including DPI queries and PNG persistence.
    /// Keep watching until the launched process has actually exited.
    pub fn finish(&self) -> Result<(), String> {
        let stopped = (|| {
            let mut launched = self.child.lock().unwrap();
            if launched.child.try_wait().map_err(|e| e.to_string())?.is_none() {
                launched.child.kill().map_err(|e| e.to_string())?;
            }
            launched.child.wait().map_err(|e| e.to_string())?;
            Ok(())
        })();
        self.watch.lock().unwrap().finish()?;
        stopped
    }
}
impl Drop for App {
    fn drop(&mut self) {
        if let Err(error) = self.finish() {
            if !std::thread::panicking() {
                panic!("capture isolation: {error}");
            }
        }
    }
}
fn check(app: &App) -> Result<(), String> {
    app.watch.lock().unwrap().check()?;
    let stderr = fs::read_to_string(&app.stderr).unwrap_or_default();
    if stderr.contains("unregistered target") {
        return Err(stderr);
    }
    if let Some(status) = app
        .child
        .lock()
        .unwrap()
        .child
        .try_wait()
        .map_err(|e| e.to_string())?
    {
        return Err(format!("application exited {status}: {stderr}"));
    }
    Ok(())
}
struct Search {
    pid: u32,
    hwnd: HWND,
    area: i64,
}
unsafe extern "system" fn visit(hwnd: HWND, param: LPARAM) -> i32 {
    let search = &mut *(param as *mut Search);
    let mut pid = 0;
    GetWindowThreadProcessId(hwnd, &mut pid);
    if pid == search.pid && IsWindowVisible(hwnd) != 0 {
        let mut rect: RECT = std::mem::zeroed();
        if GetWindowRect(hwnd, &mut rect) != 0 {
            let area = i64::from(rect.right - rect.left) * i64::from(rect.bottom - rect.top);
            if area > search.area {
                search.area = area;
                search.hwnd = hwnd;
            }
        }
    }
    1
}
fn window(app: &App) -> Result<HWND, String> {
    window_of(app.child.lock().unwrap().child.id())
}
fn window_of(pid: u32) -> Result<HWND, String> {
    let mut s = Search {
        pid,
        hwnd: std::ptr::null_mut(),
        area: 0,
    };
    unsafe {
        EnumWindows(Some(visit), &mut s as *mut _ as isize);
    }
    if s.hwnd.is_null() {
        Err("no visible application window".into())
    } else {
        Ok(s.hwnd)
    }
}
fn grab(hwnd: HWND) -> Result<Png, String> {
    unsafe {
        let mut rect: RECT = std::mem::zeroed();
        if GetWindowRect(hwnd, &mut rect) == 0 {
            return Err("GetWindowRect failed".into());
        }
        let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
        if w <= 0 || h <= 0 {
            return Err("empty window".into());
        }
        let dc = GetDC(hwnd);
        if dc.is_null() {
            return Err("GetDC failed".into());
        }
        let mem = CreateCompatibleDC(dc);
        if mem.is_null() {
            ReleaseDC(hwnd, dc);
            return Err("CreateCompatibleDC failed".into());
        }
        let bitmap = CreateCompatibleBitmap(dc, w, h);
        if bitmap.is_null() {
            DeleteDC(mem);
            ReleaseDC(hwnd, dc);
            return Err("CreateCompatibleBitmap failed".into());
        }
        let old = SelectObject(mem, bitmap);
        let printed = PrintWindow(hwnd, mem, PW_RENDERFULLCONTENT);
        SelectObject(mem, old);
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = w;
        info.bmiHeader.biHeight = -h;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        info.bmiHeader.biCompression = BI_RGB;
        let mut pixels = vec![0u8; w as usize * h as usize * 4];
        let lines = GetDIBits(
            mem,
            bitmap,
            0,
            h as u32,
            pixels.as_mut_ptr().cast(),
            &mut info,
            DIB_RGB_COLORS,
        );
        DeleteObject(bitmap);
        DeleteDC(mem);
        ReleaseDC(hwnd, dc);
        if printed == 0 || lines != h {
            Err::<Png, String>("PrintWindow or GetDIBits failed".into())
        } else {
            for p in pixels.chunks_exact_mut(4) {
                p.swap(0, 2);
                p[3] = 255;
            }
            Ok(Png {
                width: w as u32,
                height: h as u32,
                rgba: pixels,
            })
        }
    }
}
pub fn capture_pid(pid: u32) -> Result<Png, String> {
    let _dpi_context = DpiContext::enter()?;
    let image = grab(window_of(pid)?)?;
    if !image.nonblank() {
        return Err("blank or near-uniform capture".into());
    }
    if image.splash_only() {
        return Err("splash-only capture".into());
    }
    Ok(image)
}
pub fn dpi(app: &App) -> u32 {
    let Ok(_dpi_context) = DpiContext::enter() else {
        return 0;
    };
    window(app)
        .map(|w| unsafe { GetDpiForWindow(w) })
        .unwrap_or(0)
}
pub fn capture(app: &App) -> Result<Png, String> {
    let _dpi_context = DpiContext::enter()?;
    check(app)?;
    app.child.lock().unwrap().verify_build()?;
    let log_path = app.log.to_str().ok_or("capture log path is not UTF-8")?;
    capture_when_ready(log_path, Instant::now() + Duration::from_secs(30), || check(app), || {
        check(app)?;
        let hwnd = window(app)?;
        {
            let launched = app.child.lock().unwrap();
            isolation::shown(&launched, hwnd)?;
            isolation::not_foreground(&launched)?;
        }
        let result = grab(hwnd)?;
        check(app)?;
        if !result.nonblank() {
            return Err("blank or near-uniform capture".into());
        }
        if result.splash_only() {
            return Err("splash-only capture".into());
        }
        Ok(result)
    })
}
