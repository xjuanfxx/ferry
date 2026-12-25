//! Notification-area (tray) icon, straight on Win32: a hidden window receives
//! the icon's mouse messages; the menu runs there and its choice is handed to
//! the Slint event loop, so the UI is never touched from inside the window
//! procedure.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use super::super::{Power, TrayEvent};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::UI::WindowsAndMessaging::HICON;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_LARGE_ICON, NIIF_NOSOUND, NIIF_USER, NIM_ADD,
    NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const WM_TRAY: u32 = WM_APP + 1;
/// Sent to WM_TRAY when the user clicks a notification (NIN_BALLOONUSERCLICK).
const BALLOON_CLICK: u32 = WM_USER + 5;
const ID_SHOW: usize = 1;
const ID_PAUSE: usize = 2;
const ID_RESUME: usize = 3;
const ID_QUIT: usize = 4;
const ID_LIMIT_CUSTOM: usize = 5;
/// When downloads finish: ID_WHEN + 0/1/2.
const ID_WHEN: usize = 200;
/// Speed limit choices: menu id ID_LIMIT + index.
const ID_LIMIT: usize = 100;
const LIMITS_MB: [u64; 5] = [0, 1, 5, 10, 25];
/// The speed limit in force, to tick it in the menu.
static LIMIT: AtomicU64 = AtomicU64::new(0);

pub fn set_limit(bytes: u64) {
    LIMIT.store(bytes, Ordering::Relaxed);
}

/// Runs on the Slint event loop thread.
static HANDLER: OnceLock<fn(TrayEvent)> = OnceLock::new();
/// Menu texts: show, pause all, resume all, quit, speed limit, no limit,
/// custom, when downloads finish, do nothing, sleep, shut down.
static LABELS: Mutex<[String; 11]> = Mutex::new([const { String::new() }; 11]);
static TASKBAR_CREATED: OnceLock<u32> = OnceLock::new();

/// Is there an icon to come back from? Always, once it's created.
pub fn available() -> bool {
    true
}

pub struct Tray {
    nid: NOTIFYICONDATAW,
    /// Ferry's icon at the large size, shown in notifications.
    big: HICON,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Runs inside the window procedure: Windows waits for it.
static POWER: OnceLock<fn(Power)> = OnceLock::new();

pub fn on_power(f: fn(Power)) {
    let _ = POWER.set(f);
}

fn power(p: Power) {
    if let Some(f) = POWER.get() {
        f(p);
    }
}

fn send(ev: TrayEvent) {
    if let Some(f) = HANDLER.get().copied() {
        let _ = slint::invoke_from_event_loop(move || f(ev));
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_TRAY {
        match lp as u32 {
            WM_LBUTTONUP => send(TrayEvent::Show),
            WM_RBUTTONUP | WM_CONTEXTMENU => show_menu(hwnd),
            BALLOON_CLICK => send(TrayEvent::NoticeClick),
            _ => {}
        }
        return 0;
    }
    // Sleep and hibernate. Both kinds of "woke up" may come: once is enough.
    if msg == WM_POWERBROADCAST {
        match wp as u32 {
            PBT_APMSUSPEND => power(Power::Sleep),
            PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND => power(Power::Woke),
            _ => {}
        }
        return 1;
    }
    // Shutting down or signing out for sure (0 = someone cancelled it).
    if msg == WM_ENDSESSION {
        if wp != 0 {
            power(Power::End);
        }
        return 0;
    }
    if Some(&msg) == TASKBAR_CREATED.get() {
        // Explorer restarted: the icon has to be added again.
        let _ = slint::invoke_from_event_loop(|| crate::tray_readd());
        return 0;
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

unsafe fn show_menu(hwnd: HWND) {
    let labels = LABELS.lock().map(|l| l.clone()).unwrap_or_default();
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return;
    }
    let items = [(ID_SHOW, &labels[0]), (ID_PAUSE, &labels[1]), (ID_RESUME, &labels[2])];
    for (id, text) in items {
        let w = wide(text);
        AppendMenuW(menu, MF_STRING, id, w.as_ptr());
    }
    // Speed limit submenu, with the current one ticked.
    let sub = CreatePopupMenu();
    if !sub.is_null() {
        let cur = LIMIT.load(Ordering::Relaxed);
        let mut known = false;
        for (i, mb) in LIMITS_MB.iter().enumerate() {
            let text = if *mb == 0 { labels[5].clone() } else { format!("{mb} MB/s") };
            let on = cur == mb * 1024 * 1024;
            known |= on;
            let w = wide(&text);
            AppendMenuW(sub, MF_STRING | if on { MF_CHECKED } else { 0 }, ID_LIMIT + i, w.as_ptr());
        }
        AppendMenuW(sub, MF_SEPARATOR, 0, std::ptr::null());
        let custom = if known { labels[6].clone() } else { format!("{} ({})", labels[6], crate::limit_text(cur)) };
        let w = wide(&custom);
        AppendMenuW(sub, MF_STRING | if known { 0 } else { MF_CHECKED }, ID_LIMIT_CUSTOM, w.as_ptr());
        let w = wide(&labels[4]);
        AppendMenuW(menu, MF_STRING | MF_POPUP, sub as usize, w.as_ptr());
    }
    // When downloads finish (once).
    let sub = CreatePopupMenu();
    if !sub.is_null() {
        let cur = crate::power::get();
        for i in 0..3 {
            let w = wide(&labels[8 + i]);
            AppendMenuW(sub, MF_STRING | if cur == i as i32 { MF_CHECKED } else { 0 }, ID_WHEN + i, w.as_ptr());
        }
        let w = wide(&labels[7]);
        AppendMenuW(menu, MF_STRING | MF_POPUP, sub as usize, w.as_ptr());
    }
    AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
    let q = wide(&labels[3]);
    AppendMenuW(menu, MF_STRING, ID_QUIT, q.as_ptr());
    SetMenuDefaultItem(menu, ID_SHOW as u32, 0);

    let mut pt = POINT { x: 0, y: 0 };
    GetCursorPos(&mut pt);
    // Needed so the menu closes when clicking elsewhere.
    SetForegroundWindow(hwnd);
    let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN, pt.x, pt.y, 0, hwnd, std::ptr::null());
    PostMessageW(hwnd, WM_NULL, 0, 0);
    DestroyMenu(menu);
    match cmd as usize {
        ID_SHOW => send(TrayEvent::Show),
        ID_PAUSE => send(TrayEvent::PauseAll),
        ID_RESUME => send(TrayEvent::ResumeAll),
        ID_QUIT => send(TrayEvent::Quit),
        ID_LIMIT_CUSTOM => send(TrayEvent::LimitCustom),
        n if (ID_WHEN..ID_WHEN + 3).contains(&n) => send(TrayEvent::WhenDone((n - ID_WHEN) as i32)),
        n if (ID_LIMIT..ID_LIMIT + LIMITS_MB.len()).contains(&n) => send(TrayEvent::Limit(LIMITS_MB[n - ID_LIMIT] * 1024 * 1024)),
        _ => {}
    }
}

pub fn set_labels(labels: [String; 11]) {
    if let Ok(mut l) = LABELS.lock() {
        *l = labels;
    }
}

impl Tray {
    /// Creates the icon. `handler` is called on the Slint event loop.
    pub fn new(handler: fn(TrayEvent), tip: &str) -> Option<Tray> {
        let _ = HANDLER.set(handler);
        unsafe {
            let hinst = GetModuleHandleW(std::ptr::null());
            let class = wide("FerryTrayWindow");
            let wc = WNDCLASSW {
                style: 0,
                lpfnWndProc: Some(wndproc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: hinst,
                hIcon: std::ptr::null_mut(),
                hCursor: std::ptr::null_mut(),
                hbrBackground: std::ptr::null_mut(),
                lpszMenuName: std::ptr::null(),
                lpszClassName: class.as_ptr(),
            };
            RegisterClassW(&wc);
            let hwnd = CreateWindowExW(0, class.as_ptr(), class.as_ptr(), 0, 0, 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut(), hinst, std::ptr::null());
            if hwnd.is_null() {
                return None;
            }
            // PCs with "modern standby" only tell whoever asks.
            windows_sys::Win32::System::Power::RegisterSuspendResumeNotification(hwnd as _, DEVICE_NOTIFY_WINDOW_HANDLE);
            let _ = TASKBAR_CREATED.set(RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()));
            // The icon built into ferry.exe (resource 1), at the small-icon size.
            let icon = LoadImageW(hinst, 1 as _, IMAGE_ICON, GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON), LR_DEFAULTCOLOR);
            let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
            nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = hwnd;
            nid.uID = 1;
            nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
            nid.uCallbackMessage = WM_TRAY;
            nid.hIcon = icon as _;
            let big = LoadImageW(hinst, 1 as _, IMAGE_ICON, GetSystemMetrics(SM_CXICON), GetSystemMetrics(SM_CYICON), LR_DEFAULTCOLOR) as HICON;
            let mut tray = Tray { nid, big };
            tray.write_tip(tip);
            if Shell_NotifyIconW(NIM_ADD, &tray.nid) == 0 {
                return None;
            }
            Some(tray)
        }
    }

    fn write_tip(&mut self, tip: &str) {
        let w: Vec<u16> = tip.encode_utf16().take(self.nid.szTip.len() - 1).collect();
        self.nid.szTip = [0; 128];
        self.nid.szTip[..w.len()].copy_from_slice(&w);
    }

    /// Hover text, e.g. "Ferry · 6.2 MB/s · 1 active".
    pub fn set_tip(&mut self, tip: &str) {
        self.write_tip(tip);
        unsafe {
            Shell_NotifyIconW(NIM_MODIFY, &self.nid);
        }
    }

    /// A Windows notification from the tray icon. Silent: Ferry plays its own
    /// sound. Windows keeps it quiet in Do not disturb and while gaming.
    pub fn notify(&mut self, title: &str, body: &str) {
        fn put<const N: usize>(dst: &mut [u16; N], s: &str) {
            let w: Vec<u16> = s.encode_utf16().take(N - 1).collect();
            *dst = [0; N];
            dst[..w.len()].copy_from_slice(&w);
        }
        let mut nid = self.nid;
        nid.uFlags |= NIF_INFO;
        put(&mut nid.szInfoTitle, title);
        put(&mut nid.szInfo, body);
        nid.dwInfoFlags = NIIF_NOSOUND | if self.big.is_null() { 0 } else { NIIF_USER | NIIF_LARGE_ICON };
        nid.hBalloonIcon = self.big;
        unsafe {
            Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }

    pub fn readd(&self) {
        unsafe {
            Shell_NotifyIconW(NIM_ADD, &self.nid);
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        unsafe {
            Shell_NotifyIconW(NIM_DELETE, &self.nid);
            DestroyWindow(self.nid.hWnd);
        }
    }
}
