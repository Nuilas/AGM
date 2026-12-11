param(
    [Parameter(Mandatory=$true)][string]$Executable,
    [Parameter(Mandatory=$true)][string]$Screenshot
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
Add-Type -AssemblyName System.Drawing
Add-Type @'
using System;
using System.Runtime.InteropServices;
using System.Text;
public static class AioTraySmoke {
    [StructLayout(LayoutKind.Sequential)] public struct Point { public int X, Y; }
    [StructLayout(LayoutKind.Sequential)] public struct Rect { public int Left, Top, Right, Bottom; }
    [StructLayout(LayoutKind.Sequential)] public struct NotifyIconIdentifier {
        public uint Size; public IntPtr Window; public uint Id; public Guid Guid;
    }
    [StructLayout(LayoutKind.Sequential)] public struct MouseInput {
        public int X, Y; public uint Data, Flags, Time; public UIntPtr Extra;
    }
    [StructLayout(LayoutKind.Explicit, Size=32)] public struct InputUnion {
        [FieldOffset(0)] public MouseInput Mouse;
    }
    [StructLayout(LayoutKind.Sequential)] public struct Input {
        public uint Type; public InputUnion Value;
    }
    public delegate bool EnumWindow(IntPtr window, IntPtr data);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr window, out uint pid);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindowEx(IntPtr parent, IntPtr after, string cls, string title);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetClassName(IntPtr window, StringBuilder text, int count);
    [DllImport("user32.dll")] public static extern bool EnumThreadWindows(uint thread, EnumWindow callback, IntPtr data);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll")] public static extern bool IsWindow(IntPtr window);
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr window);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr window, int command);
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr window, uint message, UIntPtr w, IntPtr l);
    [DllImport("user32.dll")] public static extern bool PostThreadMessage(uint thread, uint message, UIntPtr w, IntPtr l);
    [DllImport("user32.dll")] public static extern IntPtr SendMessageTimeout(IntPtr window, uint message, UIntPtr w, IntPtr l, uint flags, uint timeout, out UIntPtr result);
    [DllImport("user32.dll")] public static extern int GetMenuItemCount(IntPtr menu);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetMenuString(IntPtr menu, uint index, StringBuilder text, int count, uint flags);
    [DllImport("user32.dll")] public static extern uint GetMenuState(IntPtr menu, uint index, uint flags);
    [DllImport("user32.dll")] public static extern bool GetMenuItemRect(IntPtr owner, IntPtr menu, uint index, out Rect rect);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr window, out Rect rect);
    [DllImport("user32.dll")] public static extern bool GetCursorPos(out Point point);
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(Point point);
    [DllImport("user32.dll")] public static extern int GetSystemMetrics(int index);
    [DllImport("user32.dll")] public static extern uint SendInput(uint count, Input[] input, int size);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr window, IntPtr dc, uint flags);
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [DllImport("shell32.dll")] public static extern int Shell_NotifyIconGetRect(ref NotifyIconIdentifier icon, out Rect rect);
    public static uint Owner(IntPtr window) { uint pid; GetWindowThreadProcessId(window, out pid); return pid; }
    public static IntPtr Tray(uint pid) {
        IntPtr window = IntPtr.Zero;
        while ((window = FindWindowEx(new IntPtr(-3), window, "RuneTray", null)) != IntPtr.Zero) {
            if (Owner(window) == pid) return window;
        }
        return IntPtr.Zero;
    }
    public static IntPtr Popup(uint thread, uint pid) {
        IntPtr result = IntPtr.Zero;
        EnumThreadWindows(thread, delegate(IntPtr window, IntPtr unused) {
            var cls = new StringBuilder(256);
            GetClassName(window, cls, cls.Capacity);
            if (Owner(window) == pid && IsWindowVisible(window) && cls.ToString() == "#32768") { result = window; return false; }
            return true;
        }, IntPtr.Zero);
        return result;
    }
    public static string MenuText(IntPtr menu, uint position) {
        var text = new StringBuilder(256);
        if (GetMenuString(menu, position, text, text.Capacity, 0x400) == 0) throw new Exception("Menu text is missing.");
        return text.ToString();
    }
    public static void ClickItem(IntPtr popup, IntPtr menu, uint position, uint pid) {
        Rect rect;
        if (Owner(popup) != pid || !IsWindowVisible(popup) || !GetMenuItemRect(IntPtr.Zero, menu, position, out rect)) throw new Exception("Test menu rectangle is unavailable.");
        var at = new Point { X = (rect.Left + rect.Right) / 2, Y = (rect.Top + rect.Bottom) / 2 };
        if (Owner(WindowFromPoint(at)) != pid) throw new Exception("Click would target another process.");
        int left = GetSystemMetrics(76), top = GetSystemMetrics(77), width = GetSystemMetrics(78), height = GetSystemMetrics(79);
        if (width <= 1 || height <= 1) throw new Exception("Desktop bounds are invalid.");
        var input = new Input[3];
        input[0].Value.Mouse = new MouseInput { X = (int)((long)(at.X-left)*65535/(width-1)), Y = (int)((long)(at.Y-top)*65535/(height-1)), Flags = 0xC001 };
        input[1].Value.Mouse.Flags = 2;
        input[2].Value.Mouse.Flags = 4;
        if (SendInput(3, input, Marshal.SizeOf(typeof(Input))) != 3) throw new Exception("Test menu input could not be delivered.");
    }
}
'@
[void][AioTraySmoke]::SetProcessDPIAware()
$cursor = New-Object AioTraySmoke+Point
$restoreCursor = [AioTraySmoke]::GetCursorPos([ref]$cursor)
$app = Start-Process -FilePath (Resolve-Path -LiteralPath $Executable) -ArgumentList '--demo' -PassThru
$window = [IntPtr]::Zero
$tray = [IntPtr]::Zero
$thread = [uint32]0
Write-Output ('Yalnız test demo PID: ' + $app.Id)
function Assert-TestWindow([IntPtr]$Handle) {
    $app.Refresh()
    if ($app.HasExited -or $Handle -eq [IntPtr]::Zero -or [AioTraySmoke]::Owner($Handle) -ne $app.Id) { throw 'Hedef pencere çalışan test sürecine ait değil.' }
}
function Wait-Visibility([bool]$Visible) {
    $deadline = [DateTime]::UtcNow.AddSeconds(10)
    do {
        Assert-TestWindow $window
        if ([AioTraySmoke]::IsWindowVisible($window) -eq $Visible) { return }
        Start-Sleep -Milliseconds 50
    } while ([DateTime]::UtcNow -lt $deadline)
    throw ('Pencere görünürlüğü değişmedi: ' + $Visible)
}
function Invoke-TrayCallback([int]$Event) {
    Assert-TestWindow $tray
    if (-not [AioTraySmoke]::PostMessage($tray, 0x8001, [UIntPtr]::new([uint32]1), [IntPtr]$Event)) { throw 'Testin tepsi olayı gönderilemedi.' }
}
function Open-TestMenu {
    Invoke-TrayCallback 0x205
    $deadline = [DateTime]::UtcNow.AddSeconds(8)
    do {
        Assert-TestWindow $tray
        $popup = [AioTraySmoke]::Popup($thread, $app.Id)
        if ($popup -ne [IntPtr]::Zero) { break }
        Start-Sleep -Milliseconds 50
    } while ([DateTime]::UtcNow -lt $deadline)
    if ($popup -eq [IntPtr]::Zero) { throw 'Test sürecinin yerel sağ tık menüsü açılmadı.' }
    $result = [UIntPtr]::Zero
    if ([AioTraySmoke]::SendMessageTimeout($popup, 0x1E1, [UIntPtr]::Zero, [IntPtr]::Zero, 2, 2000, [ref]$result) -eq [IntPtr]::Zero) { throw 'Yerel menü tanıtıcısı alınamadı.' }
    $menu = [IntPtr]([long]$result.ToUInt64())
    if ([AioTraySmoke]::GetMenuItemCount($menu) -ne 3) { throw 'Tepsi menüsü öğe sayısı hatalı.' }
    if ([AioTraySmoke]::MenuText($menu, 0) -ne 'Göster' -or [AioTraySmoke]::MenuText($menu, 2) -ne 'Çıkış') { throw 'Göster/Çıkış menüsü bulunamadı.' }
    if (([AioTraySmoke]::GetMenuState($menu, 0, 0x400) -band 3) -ne 0 -or ([AioTraySmoke]::GetMenuState($menu, 2, 0x400) -band 3) -ne 0) { throw 'Göster/Çıkış öğeleri etkin değil.' }
    return @($popup, $menu)
}
function Invoke-TestButton([string]$Label) {
    Assert-TestWindow $window
    $deadline = [DateTime]::UtcNow.AddSeconds(10)
    do {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        if ($root.Current.ProcessId -ne $app.Id) { throw 'UI Automation kökü test sürecine ait değil.' }
        $condition = New-Object System.Windows.Automation.AndCondition @(
            (New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::NameProperty, $Label)),
            (New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ControlTypeProperty, [System.Windows.Automation.ControlType]::Button))
        )
        $button = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $condition)
        if ($null -ne $button) {
            $pattern = $null
            if ($button.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$pattern)) { $pattern.Invoke(); return }
            if ($button.TryGetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern, [ref]$pattern)) { $pattern.Toggle(); return }
            throw ('Test düğmesi desteklenen bir eylem deseni sunmuyor: ' + $Label)
        }
        Start-Sleep -Milliseconds 100
    } while ([DateTime]::UtcNow -lt $deadline)
    throw ('Test düğmesi bulunamadı: ' + $Label)
}
try {
    $deadline = [DateTime]::UtcNow.AddSeconds(25)
    do {
        $app.Refresh()
        if ($app.HasExited) { throw 'Demo başlangıçta kapandı.' }
        $window = $app.MainWindowHandle
        $tray = [AioTraySmoke]::Tray($app.Id)
        if ($window -ne [IntPtr]::Zero -and $tray -ne [IntPtr]::Zero) { break }
        Start-Sleep -Milliseconds 100
    } while ([DateTime]::UtcNow -lt $deadline)
    Assert-TestWindow $window
    Assert-TestWindow $tray
    $owner = [uint32]0
    $thread = [AioTraySmoke]::GetWindowThreadProcessId($tray, [ref]$owner)
    $icon = New-Object AioTraySmoke+NotifyIconIdentifier
    $icon.Size = [Runtime.InteropServices.Marshal]::SizeOf($icon)
    $icon.Window = $tray
    $icon.Id = 1
    $iconRect = New-Object AioTraySmoke+Rect
    if ([AioTraySmoke]::Shell_NotifyIconGetRect([ref]$icon, [ref]$iconRect) -ne 0) { throw 'Windows Shell testin tepsi simgesini kaydetmedi.' }
    Invoke-TestButton 'Stüdyo hesabını seç'
    Invoke-TestButton 'Bu hesaba geç'
    if (-not [AioTraySmoke]::PostMessage($window, 0x10, [UIntPtr]::Zero, [IntPtr]::Zero)) { throw 'Test penceresine kapatma isteği gönderilemedi.' }
    Wait-Visibility $false
    Start-Sleep -Milliseconds 500
    Assert-TestWindow $window
    Invoke-TrayCallback 0x202
    Wait-Visibility $true
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $condition = New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::NameProperty, "'Stüdyo' hesabına geçilecek.")
    $deadline = [DateTime]::UtcNow.AddSeconds(8)
    do {
        $retained = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $condition)
        if ($null -ne $retained) { break }
        Start-Sleep -Milliseconds 100
    } while ([DateTime]::UtcNow -lt $deadline)
    if ($null -eq $retained) { throw 'Geri açılan pencerede seçili profil ve onay durumu korunmadı.' }
    Write-Output 'WM_CLOSE: süreç çalışıyor, pencere gizlendi; tepsi aktivasyonu aynı pencereyi ve durumu geri açtı.'
    [void][AioTraySmoke]::ShowWindow($window, 6)
    Start-Sleep -Milliseconds 200
    Invoke-TrayCallback 0x202
    Wait-Visibility $true
    $deadline = [DateTime]::UtcNow.AddSeconds(8)
    while ([AioTraySmoke]::IsIconic($window) -and [DateTime]::UtcNow -lt $deadline) { Start-Sleep -Milliseconds 50 }
    if ([AioTraySmoke]::IsIconic($window)) { throw 'Tepsi aktivasyonu küçültülmüş pencereyi geri açmadı.' }
    [void][AioTraySmoke]::PostMessage($window, 0x10, [UIntPtr]::Zero, [IntPtr]::Zero)
    Wait-Visibility $false
    $popup, $menu = Open-TestMenu
    [AioTraySmoke]::ClickItem($popup, $menu, 0, $app.Id)
    Wait-Visibility $true
    Write-Output 'Yerel sağ tık menüsündeki Göster çalıştı; küçültülmüş pencere de geri açıldı.'
    [void][AioTraySmoke]::PostMessage($window, 0x10, [UIntPtr]::Zero, [IntPtr]::Zero)
    Wait-Visibility $false
    $popup, $menu = Open-TestMenu
    $rect = New-Object AioTraySmoke+Rect
    if (-not [AioTraySmoke]::GetWindowRect($popup, [ref]$rect)) { throw 'Menü boyutu okunamadı.' }
    $bitmap = New-Object System.Drawing.Bitmap(($rect.Right-$rect.Left), ($rect.Bottom-$rect.Top))
    $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
    $dc = $graphics.GetHdc()
    try { $captured = [AioTraySmoke]::PrintWindow($popup, $dc, 2) } finally { $graphics.ReleaseHdc($dc) }
    try {
        if (-not $captured) { throw 'Testin yerel tepsi menüsü yakalanamadı.' }
        $bitmap.Save($Screenshot, [System.Drawing.Imaging.ImageFormat]::Png)
    } finally { $graphics.Dispose(); $bitmap.Dispose() }
    [AioTraySmoke]::ClickItem($popup, $menu, 2, $app.Id)
    if (-not $app.WaitForExit(15000)) { throw 'Tepsi menüsündeki Çıkış uygulamayı sonlandırmadı.' }
    if ($app.ExitCode -ne 0) { throw ('Çıkış kodu hatalı: ' + $app.ExitCode) }
    if ([AioTraySmoke]::IsWindow($tray)) { throw 'Çıkıştan sonra testin tepsi penceresi kaldı.' }
    Write-Output 'Yerel sağ tık menüsündeki Çıkış süreci kod 0 ile kapattı; tepsi penceresi kaldırıldı.'
    Write-Output 'Gerçek hesap/keyring ve Antigravity süreçleri kullanılmadı; yalnız testin menüsü görüntülendi.'
} finally {
    $app.Refresh()
    if (-not $app.HasExited) {
        if ($window -ne [IntPtr]::Zero -and [AioTraySmoke]::Owner($window) -eq $app.Id) {
            $owner = [uint32]0
            $mainThread = [AioTraySmoke]::GetWindowThreadProcessId($window, [ref]$owner)
            [void][AioTraySmoke]::PostThreadMessage($mainThread, 0x12, [UIntPtr]::Zero, [IntPtr]::Zero)
        }
        if (-not $app.WaitForExit(5000)) { $app.Kill(); $app.WaitForExit() }
        Write-Output 'Başarısız testin yalnız kendi demo süreci temizlendi.'
    }
    if ($restoreCursor) { [void][AioTraySmoke]::SetCursorPos($cursor.X, $cursor.Y) }
    $app.Dispose()
}
