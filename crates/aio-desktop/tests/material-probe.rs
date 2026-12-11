//! Yalnız `--demo` pencerelerine bağlı native malzeme probu.
//! Masaüstü/monitor yakalama, global input ve ön plan değiştirme içermez.
#![cfg(target_os = "windows")]

use std::{
    ffi::OsString,
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
    thread,
    time::{Duration, Instant},
};
use windows::{
    Graphics::{
        Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession},
        DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
    },
    Win32::{
        Foundation::{CloseHandle, HANDLE, HMODULE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::{
            Direct3D::D3D_DRIVER_TYPE_HARDWARE,
            Direct3D11::*,
            Dwm::{
                DWMWA_EXTENDED_FRAME_BOUNDS, DwmFlush, DwmGetWindowAttribute, DwmSetWindowAttribute,
            },
            Dxgi::IDXGIDevice,
            Gdi::*,
        },
        System::{
            LibraryLoader::{GetModuleHandleW, GetProcAddress},
            Threading::*,
            WinRT::{
                Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess},
                Graphics::Capture::IGraphicsCaptureItemInterop,
                RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize,
            },
        },
        UI::{
            HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext},
            WindowsAndMessaging::*,
        },
    },
    core::{Interface, PCWSTR, PWSTR, w},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
static PHASE: AtomicUsize = AtomicUsize::new(0);
const PAD: i32 = 96;
const DARK: u32 = 28;
const LIGHT: u32 = 228;

fn wide(value: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    value.as_ref().encode_wide().chain(Some(0)).collect()
}

fn owner(hwnd: HWND) -> u32 {
    let mut pid = 0;
    // HWND okunur; bu fonksiyon hiçbir pencereyi değiştirmez.
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    pid
}

fn require_owner(hwnd: HWND, pid: u32) -> Result<()> {
    if pid == 0 || hwnd.is_invalid() || owner(hwnd) != pid {
        return Err("HWND test PID'sine ait değil; işlem reddedildi".into());
    }
    Ok(())
}

fn pump(duration: Duration) {
    let until = Instant::now() + duration;
    loop {
        // Yalnız bu test thread'inin mesajları işlenir.
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if Instant::now() >= until {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
}

struct Demo {
    handle: HANDLE,
    pid: u32,
    thread: u32,
    hwnd: HWND,
}

impl Demo {
    fn start(executable: &Path, off: bool) -> Result<Self> {
        let app = wide(executable);
        let mut command = wide(format!("\"{}\" --demo", executable.display()));
        // STARTUPINFO, ilk ShowWindow'u aktivasyon istemeyen gösterime sınırlar.
        let startup = STARTUPINFOW {
            cb: size_of::<STARTUPINFOW>() as u32,
            dwFlags: STARTF_USESHOWWINDOW,
            wShowWindow: SW_SHOWNOACTIVATE.0 as u16,
            ..Default::default()
        };
        let mut vars: Vec<(OsString, OsString)> = std::env::vars_os()
            .filter(|(k, _)| {
                !k.eq_ignore_ascii_case("AIO_MATERIAL") && !k.eq_ignore_ascii_case("RUNE_GPU_LOG")
            })
            .collect();
        vars.push(("RUNE_GPU_LOG".into(), "1".into()));
        if off {
            vars.push(("AIO_MATERIAL".into(), "off".into()));
        }
        vars.sort_by_key(|(k, _)| k.to_string_lossy().to_ascii_lowercase());
        let mut environment = Vec::<u16>::new();
        for (key, value) in vars {
            let mut entry = key;
            entry.push("=");
            entry.push(value);
            environment.extend(wide(entry));
        }
        environment.push(0);
        let mut info = PROCESS_INFORMATION::default();
        // Mutlak exe yolu; shell yok, handle devri yok, yalnız --demo.
        unsafe {
            CreateProcessW(
                PCWSTR(app.as_ptr()),
                Some(PWSTR(command.as_mut_ptr())),
                None,
                None,
                false,
                CREATE_UNICODE_ENVIRONMENT,
                Some(environment.as_ptr().cast()),
                PCWSTR::null(),
                &startup,
                &mut info,
            )?;
            CloseHandle(info.hThread)?;
        }
        let mut demo = Self {
            handle: info.hProcess,
            pid: info.dwProcessId,
            thread: info.dwThreadId,
            hwnd: HWND::default(),
        };
        let deadline = Instant::now() + Duration::from_secs(30);
        while Instant::now() < deadline {
            unsafe {
                let _ = EnumWindows(Some(find_demo), LPARAM((&raw mut demo) as isize));
            }
            if !demo.hwnd.is_invalid() {
                require_owner(demo.hwnd, demo.pid)?;
                let mut cloaked = 1_u32;
                let read = unsafe {
                    DwmGetWindowAttribute(
                        demo.hwnd,
                        windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE(14),
                        (&raw mut cloaked).cast(),
                        4,
                    )
                };
                if unsafe { IsWindowVisible(demo.hwnd).as_bool() } && read.is_ok() && cloaked == 0 {
                    pump(Duration::from_millis(350));
                    return Ok(demo);
                }
            }
            if unsafe { WaitForSingleObject(demo.handle, 0) }
                == windows::Win32::Foundation::WAIT_OBJECT_0
            {
                return Err("Demo HWND oluşmadan kapandı".into());
            }
            pump(Duration::from_millis(100));
        }
        Err("Demo penceresi 30 saniyede oluşmadı".into())
    }
}

unsafe extern "system" fn find_demo(hwnd: HWND, data: LPARAM) -> windows::core::BOOL {
    // EnumWindows callback'i süresince geçerli ve yalnız testin tuttuğu Demo.
    let demo = unsafe { &mut *(data.0 as *mut Demo) };
    if owner(hwnd) == demo.pid {
        let mut title = [0_u16; 256];
        let len = unsafe { GetWindowTextW(hwnd, &mut title) };
        if String::from_utf16_lossy(&title[..len.max(0) as usize]) == "Antigravity Manager" {
            demo.hwnd = hwnd;
        }
    }
    true.into()
}

impl Drop for Demo {
    fn drop(&mut self) {
        // PID yeniden kullanılsa bile process handle yalnız oluşturduğumuz süreci gösterir.
        unsafe {
            if WaitForSingleObject(self.handle, 0) != windows::Win32::Foundation::WAIT_OBJECT_0 {
                let _ = PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0));
                if WaitForSingleObject(self.handle, 5000)
                    != windows::Win32::Foundation::WAIT_OBJECT_0
                {
                    let _ = TerminateProcess(self.handle, 1);
                    WaitForSingleObject(self.handle, 5000);
                }
            }
            let _ = CloseHandle(self.handle);
        }
    }
}

unsafe extern "system" fn backdrop_proc(hwnd: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if message == WM_ERASEBKGND {
        return LRESULT(1);
    }
    if message == WM_PAINT {
        // Tüm fırçalar yalnız testin ürettiği siyah/beyaz deseni boyar.
        unsafe {
            let mut paint = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut paint);
            let mut rect = RECT::default();
            let _ = GetClientRect(hwnd, &mut rect);
            let phase = PHASE.load(Ordering::Relaxed);
            let pitch = match phase {
                0 | 1 => rect.bottom.max(1),
                2 | 3 => 4,
                _ => 160,
            };
            let mut y = 0;
            while y < rect.bottom {
                let bright = !((y / pitch) as usize + phase % 2).is_multiple_of(2);
                let v = if bright { LIGHT } else { DARK };
                let brush =
                    CreateSolidBrush(windows::Win32::Foundation::COLORREF(v | v << 8 | v << 16));
                let strip = RECT {
                    left: 0,
                    top: y,
                    right: rect.right,
                    bottom: (y + pitch).min(rect.bottom),
                };
                FillRect(dc, &strip, brush);
                let _ = DeleteObject(brush.into());
                y += pitch;
            }
            let _ = EndPaint(hwnd, &paint);
        }
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, message, w, l) }
}

struct Backdrop {
    hwnd: HWND,
    app: HWND,
    pid: u32,
    topmost: bool,
    outer: RECT,
}
impl Backdrop {
    fn new(demo: &Demo) -> Result<Self> {
        require_owner(demo.hwnd, demo.pid)?;
        let mut area = RECT::default();
        unsafe {
            SystemParametersInfoW(
                SPI_GETWORKAREA,
                0,
                Some((&raw mut area).cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )?;
        }
        let width = 700.min(area.right - area.left - PAD * 2 - 16);
        let height = 760.min(area.bottom - area.top - PAD * 2 - 16);
        if width < 420 || height < 560 {
            return Err("Çalışma alanında güvenli test deseni için yer yok".into());
        }
        unsafe {
            SetWindowPos(
                demo.hwnd,
                Some(HWND_TOPMOST),
                area.left + 8 + PAD,
                area.top + 8 + PAD,
                width,
                height,
                SWP_NOACTIVATE,
            )?;
            let topmost = GetWindowLongW(demo.hwnd, GWL_EXSTYLE) & WS_EX_TOPMOST.0 as i32 != 0;
            let ex_style = if topmost {
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST
            } else {
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW
            };
            let module = GetModuleHandleW(None)?;
            let class = WNDCLASSW {
                lpfnWndProc: Some(backdrop_proc),
                hInstance: module.into(),
                lpszClassName: w!("AioOwnedMaterialBackdrop"),
                ..Default::default()
            };
            // Aynı testte ikinci demo için sınıf zaten kayıtlı olabilir.
            RegisterClassW(&class);
            let hwnd = CreateWindowExW(
                ex_style,
                class.lpszClassName,
                w!("AIO owned material test pattern"),
                WS_POPUP,
                area.left + 8,
                area.top + 8,
                width + PAD * 2,
                height + PAD * 2,
                None,
                None,
                Some(module.into()),
                None,
            )?;
            let mut result = Self {
                hwnd,
                app: demo.hwnd,
                pid: demo.pid,
                topmost,
                outer: RECT::default(),
            };
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            result.order()?;
            GetWindowRect(demo.hwnd, &mut result.outer)?;
            result.assert_isolated()?;
            pump(Duration::from_millis(900));
            result.order()?;
            result.assert_isolated()?;
            Ok(result)
        }
    }
    fn order(&self) -> Result<()> {
        unsafe {
            let band = if self.topmost { HWND_TOPMOST } else { HWND_TOP };
            SetWindowPos(
                self.app,
                Some(band),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )?;
            SetWindowPos(
                self.hwnd,
                Some(self.app),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )?;
        }
        Ok(())
    }
    fn assert_isolated(&self) -> Result<()> {
        require_owner(self.app, self.pid)?;
        require_owner(self.hwnd, std::process::id())?;
        let mut bg = RECT::default();
        let mut app = RECT::default();
        unsafe {
            GetWindowRect(self.hwnd, &mut bg)?;
            GetWindowRect(self.app, &mut app)?;
            let mut next = GetWindow(self.app, GW_HWNDNEXT).unwrap_or_default();
            while !next.is_invalid() && next != self.hwnd {
                let mut other = RECT::default();
                if owner(next) != self.pid
                    && IsWindowVisible(next).as_bool()
                    && GetWindowRect(next, &mut other).is_ok()
                    && other.right > other.left
                    && other.bottom > other.top
                    && other.left < app.right + PAD
                    && other.right > app.left - PAD
                    && other.top < app.bottom + PAD
                    && other.bottom > app.top - PAD
                {
                    return Err(
                        "Demo ile desen arasında görünür pencere var; capture reddedildi".into(),
                    );
                }
                next = GetWindow(next, GW_HWNDNEXT).unwrap_or_default();
            }
            if next != self.hwnd {
                return Err("Test deseni Z sıralamasında bulunamadı; capture reddedildi".into());
            }
        }
        if app.left - bg.left < PAD
            || app.top - bg.top < PAD
            || bg.right - app.right < PAD
            || bg.bottom - app.bottom < PAD
        {
            return Err("Test deseni blur kenarlarını güvenle örtmüyor; capture reddedildi".into());
        }
        Ok(())
    }
    fn phase(&self, phase: usize) -> Result<()> {
        self.order()?;
        self.assert_isolated()?;
        PHASE.store(phase, Ordering::Relaxed);
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
            let _ = UpdateWindow(self.hwnd);
        }
        pump(Duration::from_millis(300));
        self.order()?;
        unsafe {
            DwmFlush()?;
        }
        self.assert_isolated()
    }
}
impl Drop for Backdrop {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

struct Capture {
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
}
impl Capture {
    fn new(demo: &Demo) -> Result<Self> {
        require_owner(demo.hwnd, demo.pid)?;
        if !GraphicsCaptureSession::IsSupported()? {
            return Err("Windows Graphics Capture desteklenmiyor".into());
        }
        let mut device = None;
        let mut context = None;
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
        }
        let device = device.ok_or("D3D11 device yok")?;
        let context = context.ok_or("D3D11 context yok")?;
        let dxgi: IDXGIDevice = device.cast()?;
        let winrt: IDirect3DDevice =
            unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi)? }.cast()?;
        let factory: IGraphicsCaptureItemInterop =
            windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
        // Asla CreateForMonitor kullanılmaz. Item yalnız oluşturduğumuz PID'nin HWND'sidir.
        let item: GraphicsCaptureItem = unsafe { factory.CreateForWindow(demo.hwnd)? };
        let size = item.Size()?;
        if size.Width <= 0 || size.Height <= 0 {
            return Err(
                "WGC pencere boyutu 0x0 döndü (ekran uyku/kilit durumunda olabilir)".into(),
            );
        }
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &winrt,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            2,
            size,
        )?;
        let session = pool.CreateCaptureSession(&item)?;
        session.SetIsCursorCaptureEnabled(false)?;
        session.StartCapture()?;
        Ok(Self {
            pool,
            session,
            device,
            context,
        })
    }
    fn discard(&self) {
        while let Ok(frame) = self.pool.TryGetNextFrame() {
            let _ = frame.Close();
        }
    }
    fn frame(&self, backdrop: &Backdrop) -> Result<Image> {
        backdrop.assert_isolated()?;
        let until = Instant::now() + Duration::from_secs(5);
        while Instant::now() < until {
            if let Ok(mut frame) = self.pool.TryGetNextFrame() {
                while let Ok(newer) = self.pool.TryGetNextFrame() {
                    let _ = frame.Close();
                    frame = newer;
                }
                let captured = (|| -> Result<Image> {
                    let size = frame.ContentSize()?;
                    if size.Width <= 0 || size.Height <= 0 {
                        return Err("WGC boş kare döndürdü".into());
                    }
                    let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
                    let texture: ID3D11Texture2D = unsafe { access.GetInterface()? };
                    let mut desc = D3D11_TEXTURE2D_DESC::default();
                    unsafe {
                        texture.GetDesc(&mut desc);
                    }
                    desc.BindFlags = 0;
                    desc.MiscFlags = 0;
                    desc.Usage = D3D11_USAGE_STAGING;
                    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
                    let mut staging = None;
                    unsafe {
                        self.device
                            .CreateTexture2D(&desc, None, Some(&mut staging))?;
                    }
                    let staging = staging.ok_or("WGC staging texture yok")?;
                    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                    unsafe {
                        self.context.CopyResource(&staging, &texture);
                        self.context
                            .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
                    }
                    let width = size.Width as usize;
                    let height = size.Height as usize;
                    if width > desc.Width as usize
                        || height > desc.Height as usize
                        || (mapped.RowPitch as usize) < width * 4
                    {
                        unsafe {
                            self.context.Unmap(&staging, 0);
                        }
                        return Err("WGC kare/texture sınırları uyuşmuyor".into());
                    }
                    let mut bytes = vec![0_u8; width * height * 4];
                    for row in 0..height {
                        // Map başarılı; her satır GPU'nun bildirdiği row pitch sınırları içindedir.
                        unsafe {
                            std::ptr::copy_nonoverlapping(
                                (mapped.pData as *const u8).add(row * mapped.RowPitch as usize),
                                bytes.as_mut_ptr().add(row * width * 4),
                                width * 4,
                            );
                        }
                    }
                    unsafe {
                        self.context.Unmap(&staging, 0);
                    }
                    backdrop.assert_isolated()?;
                    Ok(Image {
                        width,
                        height,
                        bytes,
                    })
                })();
                let _ = frame.Close();
                return captured;
            }
            pump(Duration::from_millis(20));
        }
        Err("WGC CreateForWindow kabul edildi ancak 5 saniyede kare gelmedi".into())
    }
}
impl Drop for Capture {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

struct Image {
    width: usize,
    height: usize,
    bytes: Vec<u8>,
}
impl Image {
    fn save(&self, path: &Path) -> Result<()> {
        // 32-bit top-down BMP; hiçbir ek ekran/DC okuması yapılmaz.
        let mut out = fs::File::create(path)?;
        out.write_all(b"BM")?;
        out.write_all(&(54_u32 + self.bytes.len() as u32).to_le_bytes())?;
        out.write_all(&[0_u8; 4])?;
        out.write_all(&54_u32.to_le_bytes())?;
        out.write_all(&40_u32.to_le_bytes())?;
        out.write_all(&(self.width as i32).to_le_bytes())?;
        out.write_all(&(-(self.height as i32)).to_le_bytes())?;
        out.write_all(&1_u16.to_le_bytes())?;
        out.write_all(&32_u16.to_le_bytes())?;
        out.write_all(&[0_u8; 24])?;
        out.write_all(&self.bytes)?;
        Ok(())
    }
}

fn difference(a: &Image, b: &Image, roi: &RECT) -> Result<f64> {
    if a.width != b.width || a.height != b.height {
        return Err("WGC kare boyutu değişti".into());
    }
    let mut total = 0_u64;
    let mut count = 0_u64;
    for y in roi.top.max(0) as usize..roi.bottom.min(a.height as i32) as usize {
        for x in roi.left.max(0) as usize..roi.right.min(a.width as i32) as usize {
            let at = (y * a.width + x) * 4;
            for channel in 0..3 {
                total += a.bytes[at + channel].abs_diff(b.bytes[at + channel]) as u64;
                count += 1;
            }
        }
    }
    if count == 0 {
        return Err("Ölçüm şeridi pencere dışına düştü".into());
    }
    Ok(total as f64 / count as f64)
}

fn roi(demo: &Demo, image: &Image) -> Result<RECT> {
    require_owner(demo.hwnd, demo.pid)?;
    let mut outer = RECT::default();
    let mut client = RECT::default();
    let mut origin = POINT::default();
    unsafe {
        GetWindowRect(demo.hwnd, &mut outer)?;
        GetClientRect(demo.hwnd, &mut client)?;
        if !ClientToScreen(demo.hwnd, &mut origin).as_bool() {
            return Err("ClientToScreen başarısız".into());
        }
        let mut bounds = RECT::default();
        if DwmGetWindowAttribute(
            demo.hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&raw mut bounds).cast(),
            size_of::<RECT>() as u32,
        )
        .is_ok()
            && bounds.right - bounds.left == image.width as i32
            && bounds.bottom - bounds.top == image.height as i32
        {
            outer = bounds;
        } else if outer.right - outer.left != image.width as i32
            || outer.bottom - outer.top != image.height as i32
        {
            return Err("WGC kare ile HWND sınırları uyuşmuyor; piksel ölçümü reddedildi".into());
        }
    }
    let scale = unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(demo.hwnd) } as f32 / 96.0;
    // 60 pt hesap rayı ile içerik metninin arasındaki boşluk ana cam yüzeyine aittir.
    Ok(RECT {
        left: origin.x - outer.left + (66.0 * scale).round() as i32,
        right: origin.x - outer.left + (74.0 * scale).round() as i32,
        top: origin.y - outer.top + (90.0 * scale).round() as i32,
        bottom: origin.y - outer.top + client.bottom - (64.0 * scale).round() as i32,
    })
}

// Yalnız tanı amaçlı; uygulamanın native kararıyla karıştırılmaz.
fn apply_override(demo: &Demo, mode: &str) -> Result<()> {
    require_owner(demo.hwnd, demo.pid)?;
    if mode == "native" {
        return Ok(());
    }
    if mode == "extend" {
        let margin = windows::Win32::UI::Controls::MARGINS {
            cxLeftWidth: -1,
            cxRightWidth: -1,
            cyTopHeight: -1,
            cyBottomHeight: -1,
        };
        unsafe {
            windows::Win32::Graphics::Dwm::DwmExtendFrameIntoClientArea(demo.hwnd, &margin)?;
        }
        return Ok(());
    }
    #[repr(C)]
    struct Accent {
        state: i32,
        flags: u32,
        tint: u32,
        animation: u32,
    }
    #[repr(C)]
    struct Data {
        attribute: i32,
        data: *mut std::ffi::c_void,
        size: usize,
    }
    type Apply = unsafe extern "system" fn(HWND, *const Data) -> windows::core::BOOL;
    let accent = match mode {
        "blur" => 3,
        "acrylic" => 4,
        _ => return Err("Bilinmeyen test material modu".into()),
    };
    // Yalnız zaten yüklü sistem modülünde sabit export; DLL arama/yükleme yok.
    unsafe {
        let dll = GetModuleHandleW(w!("user32.dll"))?;
        let function = GetProcAddress(dll, windows::core::s!("SetWindowCompositionAttribute"))
            .ok_or("Accent API export yok")?;
        let function: Apply = std::mem::transmute(function);
        let none = 1_i32;
        let _ = DwmSetWindowAttribute(
            demo.hwnd,
            windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE(38),
            (&raw const none).cast(),
            4,
        );
        let mut accent = Accent {
            state: accent,
            flags: if accent == 3 { 2 } else { 0 },
            tint: 0xb0241c19,
            animation: 0,
        };
        let data = Data {
            attribute: 19,
            data: (&raw mut accent).cast(),
            size: size_of::<Accent>(),
        };
        if !function(demo.hwnd, &data).as_bool() {
            return Err("Accent isteği kabul edilmedi".into());
        }
    }
    Ok(())
}

#[test]
#[ignore = "Yalnız material-smoke.ps1 ile, sahipli --demo süreçleri kullanılarak çalıştırılır"]
fn owned_demo_material_probe() -> Result<()> {
    let executable = PathBuf::from(
        std::env::var_os("AIO_MATERIAL_TEST_EXE").ok_or("AIO_MATERIAL_TEST_EXE gerekli")?,
    )
    .canonicalize()?;
    if executable
        .file_name()
        .is_none_or(|n| !n.eq_ignore_ascii_case("agm-desktop.exe"))
    {
        return Err("Yalnız agm-desktop.exe --demo kabul edilir".into());
    }
    let output = std::env::var_os("AIO_MATERIAL_TEST_OUTPUT").map(PathBuf::from);
    if let Some(path) = &output {
        fs::create_dir_all(path)?;
    }
    let mode = std::env::var("AIO_MATERIAL_TEST_MODE").unwrap_or_else(|_| "native".into());
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        RoInitialize(RO_INIT_MULTITHREADED)?;
    }
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe {
                RoUninitialize();
            }
        }
    }
    let _apartment = Apartment;
    let mut reports = Vec::new();
    for off in [false, true] {
        let demo = Demo::start(&executable, off)?;
        let label = if off { "opaque" } else { "glass" };
        let mut backdrop_value = -1_i32;
        let backdrop_read = unsafe {
            DwmGetWindowAttribute(
                demo.hwnd,
                windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE(38),
                (&raw mut backdrop_value).cast(),
                4,
            )
        };
        let mut report = serde_json::json!({ "case": label, "pid": demo.pid, "hwnd": demo.hwnd.0 as usize,
            "dwm_read_accepted": backdrop_read.is_ok(), "dwm_system_backdrop": backdrop_value,
            "capture": "not_requested", "blur_verified": false, "transmission_verified": false });
        if let Some(directory) = &output {
            let backdrop = Backdrop::new(&demo)?;
            let capture = Capture::new(&demo)?;
            let mut images = Vec::new();
            let mut paths = Vec::new();
            for phase in 0..6 {
                backdrop.phase(phase)?;
                if !off {
                    apply_override(&demo, &mode)?;
                }
                capture.discard();
                // Son native commit'in ilk kareye girmesine izin verilir.
                unsafe {
                    let _ = InvalidateRect(Some(demo.hwnd), None, false);
                }
                pump(Duration::from_millis(240));
                unsafe {
                    DwmFlush()?;
                }
                let image = capture.frame(&backdrop)?;
                let path = directory.join(format!("{label}-{mode}-{phase}.bmp"));
                image.save(&path)?;
                paths.push(path);
                images.push(image);
            }
            let strip = roi(&demo, &images[0])?;
            let low = difference(&images[0], &images[1], &strip)?;
            let fine = difference(&images[2], &images[3], &strip)?;
            let coarse = difference(&images[4], &images[5], &strip)?;
            let ratio = if low > 0.1 { fine / low } else { 0.0 };
            let transmission = low >= 2.0;
            let blur = transmission && coarse >= low * 0.30 && ratio < 0.40;
            report["capture"] = "Windows.Graphics.Capture.CreateForWindow".into();
            report["capture_size"] = serde_json::json!([images[0].width, images[0].height]);
            report["sample_strip"] =
                serde_json::json!([strip.left, strip.top, strip.right, strip.bottom]);
            report["solid_phase_delta"] = low.into();
            report["fine_phase_delta"] = fine.into();
            report["coarse_phase_delta"] = coarse.into();
            report["fine_to_solid_ratio"] = ratio.into();
            report["transmission_verified"] = transmission.into();
            report["blur_verified"] = blur.into();
            report["files"] = serde_json::to_value(paths)?;
            if off && low >= 1.0 {
                return Err(format!("AIO_MATERIAL=off arka planı geçiriyor: {low:.3}").into());
            }
        }
        println!("MATERIAL_PROBE {}", serde_json::to_string(&report)?);
        reports.push(report);
        // Drop sırası capture -> backdrop -> demo; panic/Err yolları da aynı sahipleri kapatır.
    }
    if let Some(directory) = output {
        let report = serde_json::json!({ "executable": executable, "mode": mode, "runs": reports,
            "note": "API kabulü görsel blur kanıtı değildir; değerler yalnız testin kendi pencereleriyle ölçüldü" });
        fs::write(
            directory.join(format!("material-{mode}.json")),
            serde_json::to_vec_pretty(&report)?,
        )?;
    }
    Ok(())
}
